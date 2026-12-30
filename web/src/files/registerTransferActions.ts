import NoTrashAsk from '../components/files/NoTrashAsk.vue'
import TransferPlanning from '../components/files/TransferPlanning.vue'
import { addPanelFooter } from './footer'

addPanelFooter('transfer-planning', 25, TransferPlanning, 'area')
addPanelFooter('transfer-no-trash', 96, NoTrashAsk, 'area')
